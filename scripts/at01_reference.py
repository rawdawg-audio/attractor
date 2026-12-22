# Independent reference values for the AT-01 fixtures in crates/core/tests/at01_dynamics.rs,
# computed with 60-digit decimal arithmetic and a Taylor-series sine. Nothing here is derived
# from the Rust code. Run: python3 scripts/at01_reference.py
from decimal import Decimal as D, getcontext
getcontext().prec = 60
def dsin(x):
    # Taylor series with range reduction, 60 digits
    pi = D('3.14159265358979323846264338327950288419716939937510582097494')
    twopi = 2*pi
    x = x - (x/twopi).to_integral_value()*twopi
    term = x; s = x; n = 1
    while abs(term) > D(10)**-58:
        term = -term*x*x/((2*n)*(2*n+1)); s += term; n += 1
    return s
def lorenz(s,c): x,y,z=s; return (D(10)*(y-x), x*(c-z)-y, x*y-D(8)/D(3)*z)
def rossler(s,c): x,y,z=s; a=D('0.2'); b=D('0.2'); return (-y-z, x+a*y, b+z*(x-c))
def thomas(s,b): x,y,z=s; return (dsin(y)-b*x, dsin(z)-b*y, dsin(x)-b*z)
F={'lorenz':lorenz,'rossler':rossler,'thomas':thomas}
def rk4(f,s,c,h):
    add=lambda s,k,a: tuple(si+a*ki for si,ki in zip(s,k))
    k1=f(s,c); k2=f(add(s,k1,h/2),c); k3=f(add(s,k2,h/2),c); k4=f(add(s,k3,h),c)
    return tuple(si+h*(a+2*b+2*cc+d)/6 for si,a,b,cc,d in zip(s,k1,k2,k3,k4))
def fmt(v): return ', '.join('%.17e' % float(x) for x in v)
pts={'lorenz':[((D(1),D(1),D(1)),D(28)),((D('-8.5'),D('-3.25'),D('31.75')),D(35))],
     'rossler':[((D(1),D(0),D(0)),D('5.7')),((D('-4.5'),D('6.25'),D('0.125')),D('3.5'))],
     'thomas':[((D(1),D(0),D(0)),D('0.208186')),((D('2.5'),D('-1.75'),D('0.375')),D('0.25'))]}
hs={'lorenz':D('0.01'),'rossler':D('0.025'),'thomas':D('0.04')}
for m in ('lorenz','rossler','thomas'):
    for s,c in pts[m]:
        print(m,'state',fmt(s),'c',float(c))
        print('  deriv', fmt(F[m](s,c)))
        print('  rk4 h=%s'%hs[m], fmt(rk4(F[m],s,c,hs[m])))
        # ten steps
        t=s
        for _ in range(10): t=rk4(F[m],t,c,hs[m])
        print('  rk4x10', fmt(t))
# high-accuracy reference: RK4 at h=1e-4 for 1 unit from the canonical start after... (short horizon from the fixed starts)
for m,start,c in (('lorenz',(D(1),D(1),D(1)),D(28)),('rossler',(D(1),D(0),D(0)),D('5.7')),('thomas',(D(1),D(0),D(0)),D('0.208186'))):
    getcontext().prec = 40
    t=start; h=D('0.0005')
    for _ in range(2000): t=rk4(F[m],t,c,h)
    print(m,'ref t=1 (h=5e-4, decimal):', fmt(t))
